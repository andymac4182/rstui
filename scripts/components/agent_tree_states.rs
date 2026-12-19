    {
        use rstui_ai::{AgentForest,AgentIntent,AgentNode,AgentTree,PendingActions,PendingQueue,PendingTask,RunPhase};
        use rstui_widgets::{FieldKind,FieldSpec,FormModel,Link};
        let mut forest=AgentForest::new((0..1024).map(|i|{
            let node=AgentNode::new(i,"Testing dependencies",RunPhase::Streaming).earlier(true);
            if i==0{node}else{node.parent(0)}
        }).collect()).unwrap();
        let _pending=forest.apply(AgentIntent::Earlier(1020)).unwrap();
        paint!(AgentTree::new(&forest).offset(forest.reveal(50,area.height)));
        let owner=rstui_core::RequestId::next();
        let mut queue=PendingQueue::default();
        let mut last=None;
        for _ in 0..256{
            last=queue.push(owner,PendingTask::SignIn(Link::new("Review","https://example.org/")));
        }
        assert!(queue.select(255,last.unwrap()));
        paint!(PendingActions::new(&queue));
        let model=FormModel::new((0..140).map(|i|FieldSpec::new(i,"Account",FieldKind::Text).required())).unwrap();
        let form=queue.push(owner,PendingTask::Form{title:"Review".into(),model:Box::new(model)}).unwrap();
        assert!(queue.select(256,form));
        assert!(queue.form_mut(form).unwrap().focus(127));
        paint!(PendingActions::new(&queue).detail_rows(100));
    }
